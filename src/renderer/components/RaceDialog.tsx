// "Race this prompt…" (#168): the same prompt to 2–4 runners (account + CLI + model), each on a
// fresh worktree branch from the same commit, opened side by side.
import { useEffect, useMemo, useState } from 'react'
import { AGENT_CLI_SPECS } from '@shared/agent-clis'
import { CHAT_MODES, CHAT_MODE_LABEL, CHAT_MODEL_PATTERN, type ChatMode } from '@shared/chat'
import { RACE_PROMPT_MAX, RACE_RUNNERS_MAX, RACE_RUNNERS_MIN, type Account } from '@shared/types'
import { useActions, useApp, useServices } from '../app/services'
import { activeWorkspace, findPane, type RaceTarget } from '../app/store'
import { raceBranch, raceSlug } from '../lib/race'
import { isWorktreeCwd, projectFolder } from '../lib/team'
import { Dialog } from './Dialog'
import { ProviderLogo } from './ProviderLogo'
import { IconBranch, IconClose, IconPlus, IconRace } from './icons'

type Head = { branch: string | null; sha: string } | { error: string } | null

/** Two runners to start with: the source chat's account, then one of another CLI if any. */
function firstTargets(accounts: Account[], preferred: string | null): RaceTarget[] {
  const first = accounts.find((a) => a.id === preferred) ?? accounts[0]
  if (!first) return []
  const second =
    accounts.find((a) => a.cli !== first.cli) ?? accounts.find((a) => a.id !== first.id) ?? first
  return [
    { accountId: first.id, model: null },
    { accountId: second.id, model: null }
  ]
}

export function RaceDialog({
  paneId,
  prompt,
  focus
}: {
  paneId: string | null
  prompt: string
  /** 'runners': opened from "Send to several models…", so the runner list has the focus. */
  focus?: 'runners'
}) {
  const { api } = useServices()
  const actions = useActions()
  const config = useApp((s) => s.config)
  const focused = useApp((s) => s.focusedPaneId)
  const accountInfo = useApp((s) => s.accountInfo)
  const accounts = useMemo(
    () => config.accounts.filter((a) => AGENT_CLI_SPECS[a.cli].chat),
    [config.accounts]
  )

  // The source: the chat it came from, else the focused chat, else the project's folder.
  const source = useMemo(() => {
    const from = findPane(config, paneId ?? focused ?? '')
    if (from && !from.pane.shell && from.ws.id === config.activeWorkspace)
      return { ws: from.ws, cwd: from.pane.cwd, accountId: from.pane.accountId }
    const ws = activeWorkspace({ config })
    return {
      ws,
      cwd: projectFolder(ws),
      accountId: ws.accountId ?? config.settings.defaultAccountId
    }
  }, [config, paneId, focused])

  const [text, setText] = useState(prompt)
  const [targets, setTargets] = useState<RaceTarget[]>(() =>
    firstTargets(accounts, source.accountId)
  )
  const [mode, setMode] = useState<ChatMode | null>(config.settings.chatMode)
  const [head, setHead] = useState<Head>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let live = true
    if (!source.cwd) return
    void api.git.head(source.cwd).then((r) => {
      if (live) setHead(r.ok ? { branch: r.branch, sha: r.sha } : { error: r.error })
    })
    return () => {
      live = false
    }
  }, [api, source.cwd])

  const setTarget = (i: number, patch: Partial<RaceTarget>): void =>
    setTargets((t) => t.map((x, j) => (j === i ? { ...x, ...patch } : x)))
  const cliCount = new Set(
    targets.map((t) => accounts.find((a) => a.id === t.accountId)?.cli).filter(Boolean)
  ).size
  const modelsOk = targets.every((t) => !t.model || CHAT_MODEL_PATTERN.test(t.model))
  const remote = !!source.ws.machineId
  const ready =
    !busy &&
    !remote &&
    !!source.cwd &&
    !!head &&
    !('error' in head) &&
    text.trim() !== '' &&
    modelsOk &&
    targets.length >= RACE_RUNNERS_MIN
  const slug = raceSlug(text)

  const start = async (): Promise<void> => {
    if (!ready || !source.cwd) return
    setBusy(true)
    setError(null)
    const err = await actions.startRace({
      wsId: source.ws.id,
      cwd: source.cwd,
      prompt: text,
      targets,
      mode
    })
    setBusy(false)
    if (err) setError(err)
  }

  return (
    <Dialog onClose={actions.closeModal} className="w6 race-dlg" labelledBy="race-t">
      <form
        onSubmit={(e) => {
          e.preventDefault()
          void start()
        }}
      >
        <div className="dlg-hd">
          <h2 id="race-t">
            <IconRace /> Race this prompt
          </h2>
          <p className="hint">
            Each runner gets the same prompt on its own branch from the same commit. Compare what
            they did, then keep one.
          </p>
        </div>
        <div className="dlg-bd race-bd">
          <label className="team-f">
            <span>Prompt</span>
            <textarea
              className="inpt sans"
              rows={4}
              maxLength={RACE_PROMPT_MAX}
              value={text}
              aria-label="Race prompt"
              autoFocus={!prompt}
              placeholder="Add a dark mode toggle to the settings page"
              onChange={(e) => setText(e.target.value)}
            />
          </label>

          <div className="race-src">
            <IconBranch small />
            {remote ? (
              <span className="team-warn">Races run on this computer only.</span>
            ) : !source.cwd ? (
              <span className="team-warn">This project has no folder yet.</span>
            ) : head === null ? (
              <span>Reading {source.cwd}…</span>
            ) : 'error' in head ? (
              <span className="team-warn">{head.error}</span>
            ) : (
              <span>
                From <b>{head.branch ?? 'detached HEAD'}</b> at <code>{head.sha.slice(0, 7)}</code>{' '}
                in <span className="mono">{source.cwd}</span>
                {isWorktreeCwd(source.cwd, source.ws.worktreePorts) ? ' (a worktree)' : ''}
              </span>
            )}
          </div>

          <fieldset className="race-runners">
            <legend>
              Runners{' '}
              <em>
                {targets.length} of up to {RACE_RUNNERS_MAX}
              </em>
            </legend>
            {targets.map((t, i) => {
              const account = accounts.find((a) => a.id === t.accountId)
              const models = accountInfo[t.accountId]?.models ?? []
              return (
                <div key={i} className="race-row">
                  <span className="race-n">#{i + 1}</span>
                  <span className="race-logo">
                    {account ? (
                      <ProviderLogo cli={account.cli} fallbackName={account.name} size={15} />
                    ) : null}
                  </span>
                  <select
                    className="inpt sans"
                    aria-label={`Runner ${i + 1} account`}
                    // An empty box leaves the focus on the prompt, to type one first.
                    data-autofocus={focus === 'runners' && prompt && i === 0 ? true : undefined}
                    value={t.accountId}
                    onChange={(e) => setTarget(i, { accountId: e.target.value, model: null })}
                  >
                    {accounts.map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.name} · {AGENT_CLI_SPECS[a.cli].label}
                      </option>
                    ))}
                  </select>
                  {models.length ? (
                    <select
                      className="inpt sans"
                      aria-label={`Runner ${i + 1} model`}
                      value={t.model ?? ''}
                      onChange={(e) => setTarget(i, { model: e.target.value || null })}
                    >
                      <option value="">Default model</option>
                      {models
                        .filter((m) => m.value !== 'default')
                        .map((m) => (
                          <option key={m.value} value={m.value}>
                            {m.label}
                          </option>
                        ))}
                    </select>
                  ) : (
                    <input
                      className="inpt sans"
                      aria-label={`Runner ${i + 1} model`}
                      value={t.model ?? ''}
                      placeholder="default model"
                      aria-invalid={!!t.model && !CHAT_MODEL_PATTERN.test(t.model)}
                      onChange={(e) => setTarget(i, { model: e.target.value.trim() || null })}
                    />
                  )}
                  <code className="race-br">{raceBranch(slug, i + 1)}</code>
                  <button
                    type="button"
                    className="icon-btn sm"
                    aria-label={`Remove runner ${i + 1}`}
                    disabled={targets.length <= RACE_RUNNERS_MIN}
                    onClick={() => setTargets((x) => x.filter((_, j) => j !== i))}
                  >
                    <IconClose small />
                  </button>
                </div>
              )
            })}
            {targets.length < RACE_RUNNERS_MAX && accounts.length ? (
              <button
                type="button"
                className="team-add"
                onClick={() =>
                  setTargets((x) => [
                    ...x,
                    {
                      accountId:
                        accounts.find((a) => !x.some((t) => t.accountId === a.id))?.id ??
                        accounts[0]!.id,
                      model: null
                    }
                  ])
                }
              >
                <IconPlus small /> Add a runner
              </button>
            ) : null}
            {!accounts.length ? (
              <p className="team-warn">Add an account of a CLI with a chat view first.</p>
            ) : null}
          </fieldset>

          <label className="team-f race-mode">
            <span>
              Mode <em>for every runner</em>
            </span>
            <select
              className="inpt sans"
              value={mode ?? 'default'}
              aria-label="Race mode"
              onChange={(e) =>
                setMode(e.target.value === 'default' ? null : (e.target.value as ChatMode))
              }
            >
              {CHAT_MODES.map((m) => (
                <option key={m} value={m}>
                  {CHAT_MODE_LABEL[m]}
                </option>
              ))}
            </select>
          </label>
          {cliCount < 2 &&
          targets.length >= 2 &&
          accounts.some((a) => a.cli !== accounts[0]!.cli) ? (
            <p className="hint">Tip: different CLIs often solve a task in different ways.</p>
          ) : null}
          {error ? <div className="hint err">{error}</div> : null}
        </div>
        <div className="dlg-ft">
          <button type="button" className="btn gh" onClick={actions.closeModal}>
            Cancel
          </button>
          <button type="submit" className="btn pri" disabled={!ready}>
            <IconRace small />
            {busy ? 'Starting…' : `Start ${targets.length} runners`}
          </button>
        </div>
      </form>
    </Dialog>
  )
}
