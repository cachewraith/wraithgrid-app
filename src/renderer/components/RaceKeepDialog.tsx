// Keep this one (#168): the winner merged or cherry-picked into the branch the race started
// from (or kept as a normal worktree pane), then the others' worktrees and branches deleted,
// only those ticked. Uncommitted work is named and never ticked by default.
import { useEffect, useState } from 'react'
import { useActions, useApp, useServices } from '../app/services'
import { cleanupRows, keepMessage } from '../lib/race'
import { Dialog } from './Dialog'

type How = 'merge' | 'cherry-pick' | 'pane'

/** Uncommitted files per runner folder (null: still checking, or it is gone). */
function useChanged(dirs: string[], again: string): Record<string, number | null> {
  const { api } = useServices()
  const [changed, setChanged] = useState<Record<string, number | null>>({})
  const key = `${again}\n${dirs.join('\n')}`
  useEffect(() => {
    let live = true
    for (const d of key.split('\n').slice(1).filter(Boolean))
      void api.git.checkWorktree(d).then((r) => {
        if (live) setChanged((c) => ({ ...c, [d]: r.ok ? r.changed : null }))
      })
    return () => {
      live = false
    }
  }, [api, key])
  return changed
}

export function RaceKeepDialog({ raceId, runnerId }: { raceId: string; runnerId: string }) {
  const actions = useActions()
  const race = useApp(
    (s) => s.config.workspaces.flatMap((w) => w.races).find((r) => r.id === raceId) ?? null
  )
  const [how, setHow] = useState<How>('merge')
  const [keptHow, setKeptHow] = useState<How | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState<string | null>(null)
  const [ticked, setTicked] = useState<Record<string, boolean>>({})
  const [failed, setFailed] = useState<Record<string, string>>({})
  // Checked again once kept: the winner's work was committed then.
  const changed = useChanged(race?.runners.map((r) => r.dir) ?? [], race?.keptId ?? '')
  if (!race) return null
  const runner = race.runners.find((r) => r.id === runnerId)
  if (!runner) return null
  const n = race.runners.indexOf(runner) + 1
  const step = race.keptId === null ? 'keep' : 'clean'
  const target = race.base.branch
  const dirty = changed[runner.dir] ?? null

  const keep = async (): Promise<void> => {
    setBusy(true)
    setError(null)
    const r = await actions.keepRaceRunner(race.id, runner.id, how)
    setBusy(false)
    if (!r.ok) return setError(r.error)
    setDone(r.detail)
    setKeptHow(how)
  }

  // ---- Step 2: what to delete.
  const rows = cleanupRows(
    race,
    race.keptId ?? runner.id,
    // Opened again later: the kept one stays (how it was kept is not saved).
    keptHow ?? 'pane',
    Object.fromEntries(race.runners.map((r) => [r.id, changed[r.dir] ?? null]))
  )
  const isTicked = (id: string, byDefault: boolean): boolean => ticked[id] ?? byDefault
  const picked = rows.filter((r) => isTicked(r.runner.id, r.checked))
  const lost = picked.reduce((k, r) => k + (r.changed ?? 0), 0)
  const clean = async (): Promise<void> => {
    setBusy(true)
    const out = await actions.discardRaceRunners(
      race.id,
      picked.map((r) => ({ runnerId: r.runner.id, force: (r.changed ?? 0) > 0 }))
    )
    setBusy(false)
    const bad = Object.fromEntries(
      out.filter((o) => o.error).map((o) => [o.runnerId, o.error as string])
    )
    setFailed(bad)
    if (!Object.keys(bad).length) {
      actions.finishRace(race.id)
      actions.closeModal()
    }
  }

  return (
    <Dialog
      onClose={actions.closeModal}
      className="w6 race-dlg"
      role="alertdialog"
      labelledBy="rk-t"
    >
      <div className="dlg-hd">
        <h2 id="rk-t">{step === 'keep' ? `Keep #${n}, ${runner.branch}?` : 'Clean up the race'}</h2>
      </div>
      {step === 'keep' ? (
        <>
          <div className="dlg-bd race-bd">
            <fieldset className="team-f team-folder race-how">
              <legend>How</legend>
              <label>
                <input
                  type="radio"
                  name="rk-how"
                  checked={how === 'merge'}
                  disabled={!target}
                  onChange={() => setHow('merge')}
                />
                <span>
                  Merge into <code>{target ?? 'its branch'}</code>
                  <small>
                    One merge commit on {target ?? 'the source branch'}, its history kept.
                  </small>
                </span>
              </label>
              <label>
                <input
                  type="radio"
                  name="rk-how"
                  checked={how === 'cherry-pick'}
                  disabled={!target}
                  onChange={() => setHow('cherry-pick')}
                />
                <span>
                  Cherry-pick its commits onto <code>{target ?? 'its branch'}</code>
                  <small>Its commits copied on top, no merge commit.</small>
                </span>
              </label>
              <label>
                <input
                  type="radio"
                  name="rk-how"
                  checked={how === 'pane'}
                  onChange={() => setHow('pane')}
                />
                <span>
                  Keep working in it
                  <small>A normal worktree pane on {runner.branch}; merge it later yourself.</small>
                </span>
              </label>
            </fieldset>
            <p className="hint">
              {how === 'pane'
                ? 'Nothing is merged.'
                : dirty === null
                  ? 'Checking it for uncommitted work…'
                  : dirty
                    ? `Its ${dirty} uncommitted ${dirty === 1 ? 'file is' : 'files are'} committed on ${runner.branch} first, as “${keepMessage(race.prompt)}”.`
                    : 'Everything in it is committed.'}{' '}
              {how !== 'pane' ? `Into ${race.base.cwd}.` : ''}
            </p>
            {error ? <div className="hint err">{error}</div> : null}
          </div>
          <div className="dlg-ft">
            <button className="btn gh" onClick={actions.closeModal} data-autofocus>
              Cancel
            </button>
            <button
              className="btn pri"
              onClick={() => void keep()}
              disabled={busy || (how !== 'pane' && dirty === null)}
            >
              {busy ? 'Keeping…' : `Keep #${n}`}
            </button>
          </div>
        </>
      ) : (
        <>
          <div className="dlg-bd race-bd">
            {done ? (
              <div className="race-done" role="status">
                {done}
              </div>
            ) : null}
            <p className="hint">
              Delete these worktrees and their <code>race/…</code> branches? Unticked ones stay as
              normal worktree panes.
            </p>
            <ul className="race-clean" aria-label="Runners to delete">
              {rows.map((r) => {
                const i = race.runners.indexOf(r.runner) + 1
                const on = isTicked(r.runner.id, r.checked)
                return (
                  <li key={r.runner.id}>
                    <label>
                      <input
                        type="checkbox"
                        checked={on}
                        disabled={r.changed === null && !failed[r.runner.id]}
                        onChange={(e) =>
                          setTicked((t) => ({ ...t, [r.runner.id]: e.target.checked }))
                        }
                      />
                      <span>
                        #{i} <code>{r.runner.branch}</code>
                        {r.kept ? ' (kept, merged)' : ''}
                        <small className={(r.changed ?? 0) > 0 ? 'team-warn' : ''}>
                          {r.changed === null
                            ? 'checking…'
                            : r.changed
                              ? `${r.changed} uncommitted ${r.changed === 1 ? 'file' : 'files'}: lost if deleted`
                              : 'nothing uncommitted'}
                        </small>
                        {failed[r.runner.id] ? (
                          <small className="hint err">{failed[r.runner.id]}</small>
                        ) : null}
                      </span>
                    </label>
                  </li>
                )
              })}
            </ul>
          </div>
          <div className="dlg-ft">
            <button
              className="btn gh"
              data-autofocus
              onClick={() => {
                actions.finishRace(race.id)
                actions.closeModal()
              }}
            >
              Keep them all
            </button>
            <button
              className={`btn ${lost ? 'dng' : 'pri'}`}
              disabled={busy || !picked.length}
              onClick={() => void clean()}
            >
              {busy
                ? 'Deleting…'
                : lost
                  ? `Delete ${picked.length} and lose ${lost} ${lost === 1 ? 'file' : 'files'}`
                  : `Delete ${picked.length}`}
            </button>
          </div>
        </>
      )}
    </Dialog>
  )
}
