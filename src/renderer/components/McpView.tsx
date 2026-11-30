// MCP servers (#172): one list of the servers every claude, codex and agy account has, read
// and changed through each account's own `mcp` command, an Add dialog that puts a server in
// several accounts (or a project) at once, and the project page's own servers. Env and header
// values are typed into password fields, sent once, and never come back from main.
import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { AGENT_CLI_LABEL } from '@shared/agent-clis'
import type { AccountMcp, ModInstallResult } from '@shared/ipc-contract'
import { MCP_CLIS, checkMcpServer, isMcpCli, mcpSupport, type McpServer } from '@shared/mcp'
import type { Account, Workspace } from '@shared/types'
import { useApp, usePref, useServices } from '../app/services'
import {
  emptyMcpForm,
  formToServer,
  mergeServers,
  statusText,
  type McpForm,
  type McpRow
} from '../lib/mcp'
import { Dialog } from './Dialog'
import { ProviderLogo } from './ProviderLogo'
import { IconClose, IconPlus, IconRestart } from './icons'

/** What an add for several accounts came to, as one line; null when all took it. */
function addError(res: ModInstallResult): string | null {
  if (!res.ok) return res.error
  return res.failed.map((f) => `${f.account}: ${f.error}`).join('\n') || null
}

function ServerTags({ s }: { s: McpServer }) {
  return (
    <>
      <span className="cli-tag">{s.transport}</span>
      {s.scope !== 'user' ? <span className="cli-tag">{s.scope}</span> : null}
    </>
  )
}

/** Names of the env vars and headers a server sets; their values are never here. */
function keysLine(s: McpServer): string | null {
  const parts = [
    s.envKeys.length ? `env ${s.envKeys.join(', ')}` : null,
    s.headerKeys.length ? `headers ${s.headerKeys.join(', ')}` : null
  ].filter(Boolean)
  return parts.length ? parts.join(' · ') : null
}

function Status({ s }: { s: McpServer }) {
  const st = statusText(s)
  return (
    <span className={`mcp-st${st.tone}`} title={s.detail ?? undefined}>
      {st.text}
    </span>
  )
}

function ServerRow({
  row,
  accounts,
  onChanged
}: {
  row: McpRow
  accounts: Account[]
  onChanged: () => Promise<void>
}) {
  const { api } = useServices()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [confirm, setConfirm] = useState<string | null>(null)
  const { server } = row
  const accountOf = (id: string) => accounts.find((a) => a.id === id)
  const removable = row.on.filter((o) => o.server.removable)

  // agy accounts share one config: one remove (or switch) covers them all.
  const once = (ids: string[]): string[] => {
    let agy = false
    return ids.filter((id) => {
      if (accountOf(id)?.cli !== 'agy') return true
      if (agy) return false
      agy = true
      return true
    })
  }

  const run = async (
    ids: string[],
    step: (id: string) => Promise<{ ok: boolean; error?: string }>
  ) => {
    setBusy(true)
    setConfirm(null)
    const errors: string[] = []
    for (const id of once(ids)) {
      const r = await step(id)
      if (!r.ok) errors.push(`${accountOf(id)?.name ?? id}: ${r.error}`)
    }
    await onChanged()
    setBusy(false)
    setError(errors.join('\n') || null)
  }
  const remove = (ids: string[]) => run(ids, (id) => api.mcp.remove(id, server.name))
  const toggle = (on: boolean) =>
    run(
      row.on.filter((o) => o.server.toggleable).map((o) => o.accountId),
      (id) => api.mcp.setEnabled(id, server.name, on)
    )
  const toggleable = row.on.some((o) => o.server.toggleable)
  const allOn = row.on.every((o) => o.server.enabled !== false)
  const keys = keysLine(server)

  return (
    <div className="mod-row mcp-row" role="listitem" aria-label={server.name}>
      <div className="mod-tx">
        <span className="mod-nm">
          {server.name}
          <ServerTags s={server} />
        </span>
        <span className="mcp-target" title={server.target}>
          {server.target}
        </span>
        {keys ? <span className="hint">{keys}</span> : null}
        <div className="mcp-accts">
          {row.on.map((o) => {
            const acc = accountOf(o.accountId)
            if (!acc) return null
            const key = `${server.name}|${acc.id}`
            return (
              <span className="mcp-acct" key={acc.id}>
                <ProviderLogo cli={acc.cli} fallbackName={acc.name} size={12} />
                <span className="mcp-an">{acc.name}</span>
                <Status s={o.server} />
                {row.on.length > 1 && o.server.removable ? (
                  confirm === key ? (
                    <button
                      className="btn dng sm"
                      disabled={busy}
                      aria-label={`Confirm remove ${server.name} from ${acc.name}`}
                      onClick={() => void remove([acc.id])}
                      onBlur={() => setConfirm(null)}
                    >
                      Remove
                    </button>
                  ) : (
                    <button
                      className="icon-btn sm"
                      disabled={busy}
                      aria-label={`Remove ${server.name} from ${acc.name}`}
                      title={`Remove from ${acc.name}`}
                      onClick={() => setConfirm(key)}
                    >
                      <IconClose small />
                    </button>
                  )
                ) : null}
              </span>
            )
          })}
        </div>
        {row.on.some((o) => accountOf(o.accountId)?.cli === 'agy') ? (
          <span className="hint">agy keeps one list for every agy account on this computer.</span>
        ) : null}
        {error ? <span className="hint err">{error}</span> : null}
      </div>
      {removable.length ? (
        <button
          className={`btn sm${confirm === '*' ? ' dng' : ' gh'}`}
          disabled={busy}
          aria-label={confirm === '*' ? `Confirm remove ${server.name}` : `Remove ${server.name}`}
          onClick={() =>
            confirm === '*' ? void remove(removable.map((o) => o.accountId)) : setConfirm('*')
          }
          onBlur={() => setConfirm((c) => (c === '*' ? null : c))}
        >
          {busy
            ? 'Working…'
            : confirm === '*'
              ? removable.length > 1
                ? `Remove from ${removable.length} accounts`
                : 'Click to remove'
              : 'Remove'}
        </button>
      ) : null}
      {toggleable ? (
        <button
          className={`sw${allOn ? ' on' : ''}`}
          role="switch"
          aria-checked={allOn}
          aria-label={`${server.name} enabled`}
          disabled={busy}
          onClick={() => void toggle(!allOn)}
        />
      ) : null}
    </div>
  )
}

function PairRows({
  label,
  rows,
  keyHint,
  onChange
}: {
  label: 'Environment variable' | 'Header'
  rows: McpForm['env']
  keyHint: string
  onChange: (rows: McpForm['env']) => void
}) {
  const set = (i: number, part: Partial<McpForm['env'][number]>) =>
    onChange(rows.map((r, j) => (j === i ? { ...r, ...part } : r)))
  return (
    <div className="fld">
      <span className="lbl">{label}s</span>
      {rows.map((r, i) => (
        <div className="mcp-pair" key={i}>
          <input
            className="inpt"
            aria-label={`${label} ${i + 1} name`}
            placeholder={keyHint}
            value={r.key}
            spellCheck={false}
            autoComplete="off"
            onChange={(e) => set(i, { key: e.target.value })}
          />
          {/* A secret: masked as typed, never shown again. */}
          <input
            className="inpt"
            type="password"
            aria-label={`${label} ${i + 1} value`}
            placeholder="Value"
            value={r.value}
            autoComplete="new-password"
            onChange={(e) => set(i, { value: e.target.value })}
          />
          <button
            type="button"
            className="icon-btn"
            aria-label={`Remove ${label.toLowerCase()} ${i + 1}`}
            onClick={() => onChange(rows.filter((_, j) => j !== i))}
          >
            <IconClose />
          </button>
        </div>
      ))}
      <button
        type="button"
        className="btn gh sm"
        style={{ alignSelf: 'flex-start' }}
        onClick={() => onChange([...rows, { key: '', value: '' }])}
      >
        <IconPlus small />
        Add {label.toLowerCase()}
      </button>
    </div>
  )
}

export type McpTarget = { kind: 'accounts' } | { kind: 'project'; workspace: Workspace }

/** Add server: what it is, then where it goes (accounts, or the project's folder). */
export function McpAddDialog({
  target,
  onClose,
  onAdded
}: {
  target: McpTarget
  onClose: () => void
  onAdded: () => void
}) {
  const { api } = useServices()
  const accounts = useApp((s) => s.config.accounts).filter((a) => isMcpCli(a.cli))
  const [form, setForm] = useState<McpForm>(emptyMcpForm)
  const addToAll = usePref('mcpAddTo') === 'all'
  const [picked, setPicked] = useState<string[]>(() => (addToAll ? accounts.map((a) => a.id) : []))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const server = formToServer(form)
  const project = target.kind === 'project'
  const why = (a: Account) => mcpSupport(a.cli, server, project ? 'project' : 'user')
  const able = accounts.filter((a) => !why(a))
  const chosen = picked.filter((id) => able.some((a) => a.id === id))
  const all = able.length > 0 && chosen.length === able.length
  const set = (part: Partial<McpForm>) => {
    setForm((f) => ({ ...f, ...part }))
    setError(null)
  }

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const checked = checkMcpServer(server)
    if (!checked.ok) return setError(checked.error)
    if (!project && chosen.length === 0) return setError('Pick at least one account.')
    setBusy(true)
    let err: string | null
    let someTook: boolean
    if (project) {
      const res = await api.mcp.addProject(target.workspace.id, checked.server)
      err = res.ok ? null : res.error
      someTook = res.ok
    } else {
      const res = await api.mcp.add(checked.server, chosen)
      err = addError(res)
      someTook = res.ok && res.failed.length < chosen.length
    }
    setBusy(false)
    if (someTook) onAdded()
    if (err) setError(err)
    else onClose()
  }

  return (
    <Dialog onClose={onClose} labelledBy="mcp-add-t" className="pinned w6 mcp-dlg">
      <form onSubmit={(e) => void submit(e)} aria-busy={busy}>
        <div className="dlg-hd">
          <h2 id="mcp-add-t">
            {project ? `Add a server to ${target.workspace.name}` : 'Add MCP server'}
          </h2>
          <button
            type="button"
            className="icon-btn"
            aria-label="Close dialog (Esc)"
            onClick={onClose}
          >
            <IconClose />
          </button>
        </div>
        <div className="dlg-bd">
          <div className="fld">
            <label className="lbl" htmlFor="mcp-name">
              Name
            </label>
            <input
              id="mcp-name"
              className="inpt"
              value={form.name}
              placeholder="github"
              spellCheck={false}
              autoComplete="off"
              maxLength={64}
              data-autofocus
              onChange={(e) => set({ name: e.target.value })}
            />
          </div>
          <div className="fld">
            <span className="lbl" id="mcp-tr">
              Transport
            </span>
            <div className="seg" role="radiogroup" aria-labelledby="mcp-tr">
              {(
                [
                  ['stdio', 'Command (stdio)'],
                  ['http', 'HTTP'],
                  ['sse', 'SSE']
                ] as const
              ).map(([id, label]) => (
                <button
                  type="button"
                  key={id}
                  className={`seg-btn${form.transport === id ? ' on' : ''}`}
                  role="radio"
                  aria-checked={form.transport === id}
                  onClick={() => set({ transport: id })}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>
          {form.transport === 'stdio' ? (
            <>
              <div className="fld">
                <label className="lbl" htmlFor="mcp-cmd">
                  Command
                </label>
                <input
                  id="mcp-cmd"
                  className="inpt mono"
                  value={form.command}
                  placeholder="npx"
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(e) => set({ command: e.target.value })}
                />
              </div>
              <div className="fld">
                <label className="lbl" htmlFor="mcp-args">
                  Arguments <span className="np-opt">(one per line)</span>
                </label>
                <textarea
                  id="mcp-args"
                  className="inpt mono mcp-args"
                  rows={3}
                  value={form.args}
                  placeholder={'-y\n@modelcontextprotocol/server-filesystem\n~/work'}
                  spellCheck={false}
                  onChange={(e) => set({ args: e.target.value })}
                />
              </div>
              <PairRows
                label="Environment variable"
                rows={form.env}
                keyHint="API_KEY"
                onChange={(env) => set({ env })}
              />
            </>
          ) : (
            <>
              <div className="fld">
                <label className="lbl" htmlFor="mcp-url">
                  URL
                </label>
                <input
                  id="mcp-url"
                  className="inpt mono"
                  value={form.url}
                  placeholder="https://mcp.example.com/mcp"
                  spellCheck={false}
                  autoComplete="off"
                  onChange={(e) => set({ url: e.target.value })}
                />
              </div>
              <PairRows
                label="Header"
                rows={form.headers}
                keyHint="Authorization"
                onChange={(headers) => set({ headers })}
              />
            </>
          )}

          {project ? (
            <div className="note">
              <span>
                Goes in <span className="mono">.mcp.json</span> in the project's folder, through
                claude. Everyone who opens the folder gets it, so keep secrets out of it: claude
                asks each person before it starts a project server.
              </span>
            </div>
          ) : (
            <div className="fld" role="group" aria-labelledby="mcp-acc-l">
              <span className="lbl" id="mcp-acc-l">
                Accounts
              </span>
              {accounts.length === 0 ? (
                <span className="hint">No claude, codex or agy account yet.</span>
              ) : (
                <>
                  <label className="mcp-check">
                    <input
                      type="checkbox"
                      checked={all}
                      disabled={able.length === 0}
                      onChange={(e) => setPicked(e.target.checked ? able.map((a) => a.id) : [])}
                    />
                    All accounts
                  </label>
                  {accounts.map((a) => {
                    const no = why(a)
                    return (
                      <label
                        className={`mcp-check${no ? ' off' : ''}`}
                        key={a.id}
                        title={no ?? undefined}
                      >
                        <input
                          type="checkbox"
                          checked={!no && chosen.includes(a.id)}
                          disabled={!!no}
                          onChange={(e) =>
                            setPicked((p) =>
                              e.target.checked ? [...p, a.id] : p.filter((x) => x !== a.id)
                            )
                          }
                        />
                        <ProviderLogo cli={a.cli} fallbackName={a.name} size={13} />
                        {a.name}
                        <span className="hint">{no ?? AGENT_CLI_LABEL[a.cli]}</span>
                      </label>
                    )
                  })}
                  <span className="hint">
                    Added at user scope, through each account's own{' '}
                    <span className="mono">mcp add</span>.
                  </span>
                </>
              )}
            </div>
          )}
        </div>
        <div className="dlg-ft">
          {error ? (
            <span className="hint err mcp-err" role="alert">
              {error}
            </span>
          ) : null}
          <button type="button" className="btn gh" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn pri" disabled={busy}>
            {busy ? 'Adding…' : 'Add server'}
          </button>
        </div>
      </form>
    </Dialog>
  )
}

export function McpView() {
  const { api } = useServices()
  const allAccounts = useApp((s) => s.config.accounts)
  const accounts = allAccounts.filter((a) => isMcpCli(a.cli))
  const others = [...new Set(allAccounts.filter((a) => !isMcpCli(a.cli)).map((a) => a.cli))]
  const [results, setResults] = useState<AccountMcp[] | null>(null)
  // Loading until the first list arrives.
  const [loading, setLoading] = useState(true)
  const [adding, setAdding] = useState(false)

  const load = useCallback(async () => {
    setLoading(true)
    setResults(await api.mcp.list())
    setLoading(false)
  }, [api])
  useEffect(() => {
    let live = true
    void api.mcp.list().then((r) => {
      if (!live) return
      setResults(r)
      setLoading(false)
    })
    return () => {
      live = false
    }
  }, [api])

  const rows = results ? mergeServers(results) : []
  const failed = (results ?? []).flatMap((r) => {
    const account = accounts.find((a) => a.id === r.accountId)
    return !r.ok && account ? [{ account, error: r.error }] : []
  })

  return (
    <div className="page">
      <div className="set">
        <div className="pg-hd" style={{ paddingBottom: 18 }}>
          <div>
            <h1>MCP servers</h1>
            <p>
              Tools and data sources your agents can use. Each account's own CLI lists, adds and
              removes them, so nothing is copied out of its folder.
            </p>
          </div>
          <div className="acts">
            <button className="btn" disabled={loading} onClick={() => void load()}>
              <IconRestart />
              {loading ? 'Refreshing…' : 'Refresh'}
            </button>
            <button className="btn pri" disabled={!accounts.length} onClick={() => setAdding(true)}>
              <IconPlus />
              Add server
            </button>
          </div>
        </div>

        <h2 className="sgrp">Servers</h2>
        <div className="srow">
          <div>
            <h3>
              {accounts.length > 1
                ? `All ${accounts.length} accounts`
                : (accounts[0]?.name ?? 'No account yet')}
            </h3>
            <p className="ex">
              One list for every {MCP_CLIS.join(', ')} account, with what each CLI reports about the
              server. Running chats pick up a change when they restart.
            </p>
          </div>
          <div className="ctl">
            {failed.map((f) => (
              <span className="hint err" key={f.account.id}>
                {f.account.name}: {f.error}
              </span>
            ))}
            {accounts.length === 0 ? (
              <span className="hint">
                Add a claude, codex or agy account to manage its servers.
              </span>
            ) : !results ? (
              <span className="hint">
                Asking each CLI… (claude checks every server, which takes a moment)
              </span>
            ) : rows.length === 0 ? (
              failed.length < results.length ? (
                <span className="hint">No MCP servers yet. Add one with Add server.</span>
              ) : null
            ) : (
              <div className="mod-list" role="list" aria-label="MCP servers">
                {rows.map((row) => (
                  <ServerRow key={row.key} row={row} accounts={accounts} onChanged={load} />
                ))}
              </div>
            )}
          </div>
        </div>
        {others.length ? (
          <div className="srow">
            <div>
              <h3>Not managed here yet</h3>
            </div>
            <div className="ctl">
              <span className="hint">
                {others.map((c) => AGENT_CLI_LABEL[c]).join(', ')}: Wraithgrid only changes MCP
                servers through a CLI's own <span className="mono">mcp</span> command, and these
                haven't been checked yet. Set their servers up in the CLI itself.
              </span>
            </div>
          </div>
        ) : null}
      </div>
      {adding ? (
        <McpAddDialog
          target={{ kind: 'accounts' }}
          onClose={() => setAdding(false)}
          onAdded={() => void load()}
        />
      ) : null}
    </div>
  )
}

/** A project's own servers on its page: what claude lists in its folder and not at home. */
export function ProjectMcpSection({ ws }: { ws: Workspace }) {
  const { api } = useServices()
  const hasClaude = useApp((s) => s.config.accounts.some((a) => a.cli === 'claude'))
  const [res, setRes] = useState<Awaited<ReturnType<typeof api.mcp.project>> | null>(null)
  const [adding, setAdding] = useState(false)
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(async () => {
    setRes(await api.mcp.project(ws.id))
  }, [api, ws.id])
  useEffect(() => {
    if (!hasClaude) return
    let live = true
    void api.mcp.project(ws.id).then((r) => {
      if (live) setRes(r)
    })
    return () => {
      live = false
    }
  }, [api, ws.id, hasClaude])
  if (!hasClaude) return null

  const remove = async (name: string) => {
    setBusy(name)
    const r = await api.mcp.removeProject(ws.id, name)
    await load()
    setBusy(null)
    setError(r.ok ? null : r.error)
  }
  const servers = res?.ok ? res.servers : []

  return (
    <section className="team mcp-proj" aria-label="Project MCP servers">
      <div className="team-hd">
        <h2 className="pj-h">MCP servers</h2>
        <span className="team-n">
          {!res
            ? 'Asking claude…'
            : !res.ok
              ? res.error
              : servers.length
                ? `${servers.length} in this project`
                : 'Servers only this project uses'}
        </span>
        <button className="btn gh" disabled={!res?.ok} onClick={() => setAdding(true)}>
          <IconPlus small />
          Add server
        </button>
      </div>
      {servers.length ? (
        <div className="team-list" role="list" aria-label="Project MCP servers">
          {servers.map((s) => (
            <div className="team-row mcp-prow" role="listitem" aria-label={s.name} key={s.name}>
              <span className="team-role">{s.name}</span>
              <span className="team-m">
                <ServerTags s={s} />
              </span>
              <span className="team-m mcp-target" title={s.target}>
                {s.target}
              </span>
              <Status s={s} />
              {s.removable ? (
                <button
                  className="btn gh sm"
                  disabled={busy !== null}
                  aria-label={`Remove ${s.name} from the project`}
                  onClick={() => void remove(s.name)}
                >
                  {busy === s.name ? 'Removing…' : 'Remove'}
                </button>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
      {error ? <span className="hint err">{error}</span> : null}
      {adding ? (
        <McpAddDialog
          target={{ kind: 'project', workspace: ws }}
          onClose={() => setAdding(false)}
          onAdded={() => void load()}
        />
      ) : null}
    </section>
  )
}
