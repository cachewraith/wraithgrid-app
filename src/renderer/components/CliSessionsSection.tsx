// "From claude and codex" on the project page: sessions the project's accounts' CLIs keep on
// disk for its folders that are no chat here yet, each opened as a chat that resumes it.
// Collapsed by default; the palette's "Import a session from claude/codex…" opens it.
import { useEffect, useRef, useState } from 'react'
import type { CliSession, CliSessionsResult } from '@shared/ipc-contract'
import type { Workspace } from '@shared/types'
import { useActions, useApp, useServices } from '../app/services'
import { agoWords, unknownSessions } from '../lib/cli-sessions'
import { ProviderLogo } from './ProviderLogo'
import { IconChevron } from './icons'
import { clockOpts } from '../lib/time'

const REMOTE = 'Only on this computer for now'

function Row({
  row,
  account,
  now,
  busy,
  onOpen
}: {
  row: CliSession
  account: string
  now: number
  busy: boolean
  onOpen: () => void
}) {
  const at = new Date(row.modifiedAt)
  return (
    <div className="pj-hrow cli-row">
      <span className="cli-who">
        <ProviderLogo cli={row.cli} size={13} />
        <span className="pj-m">{account}</span>
      </span>
      <span className="pj-t" title={row.title}>
        {row.title}
      </span>
      <span className="pj-st" title={at.toLocaleString(undefined, clockOpts())}>
        {agoWords(row.modifiedAt, now)}
      </span>
      <button
        className="btn gh sm"
        disabled={busy}
        aria-label={`Open ${row.title}`}
        onClick={onOpen}
      >
        {busy ? 'Opening…' : 'Open'}
      </button>
    </div>
  )
}

export function CliSessionsSection({ ws, now }: { ws: Workspace; now: number }) {
  const { api, store } = useServices()
  const actions = useActions()
  const config = useApp((s) => s.config)
  const anchor = useApp((s) => s.projectAnchor)
  const hasCli = config.accounts.some((a) => a.cli === 'claude' || a.cli === 'codex')
  const remote = !!ws.machineId
  const [open, setOpen] = useState(false)
  // The answer for the project it was asked for (another project's never shows here).
  const [got, setGot] = useState<{ wsId: string; res: CliSessionsResult } | null>(null)
  const res = got?.wsId === ws.id ? got.res : null
  const [opening, setOpening] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const ref = useRef<HTMLElement>(null)

  useEffect(() => {
    if (!hasCli || remote) return
    let live = true
    void api.chat.cliSessions(ws.id).then((r) => {
      if (live) setGot({ wsId: ws.id, res: r })
    })
    return () => {
      live = false
    }
  }, [api, ws.id, hasCli, remote])

  // The palette's "Import a session…": opened here, scrolled to once it is drawn open.
  if (anchor === 'cliSessions' && !open) setOpen(true)
  useEffect(() => {
    if (anchor !== 'cliSessions') return
    ref.current?.scrollIntoView({ block: 'start' })
    store.getState().clearProjectAnchor()
  }, [anchor, store])

  if (!hasCli) return null
  const rows = res?.ok ? unknownSessions(res.sessions, config) : []
  const nameOf = (id: string): string => config.accounts.find((a) => a.id === id)?.name ?? id
  const note = remote
    ? REMOTE
    : !res
      ? 'Looking…'
      : !res.ok
        ? res.error
        : (error ?? (open && !rows.length ? 'Nothing new for this project’s folders' : null))

  const openRow = async (row: CliSession): Promise<void> => {
    setOpening(row.sessionId)
    setError(null)
    const err = await actions.openCliSession(ws.id, row)
    setOpening(null)
    if (err) setError(err)
  }

  return (
    <section className="team cli-ses" aria-label="Sessions from claude and codex" ref={ref}>
      <div className="team-hd">
        <h2 className="pj-h">
          <button
            className="cli-tog"
            aria-expanded={open && !remote}
            disabled={remote}
            onClick={() => setOpen((v) => !v)}
          >
            <IconChevron small />
            From claude and codex{remote || !res?.ok ? '' : ` (${rows.length})`}
          </button>
        </h2>
        {note ? <span className="team-n">{note}</span> : null}
      </div>
      {open && !remote && rows.length ? (
        <div className="pj-list">
          {rows.map((r) => (
            <Row
              key={`${r.cli}:${r.sessionId}`}
              row={r}
              account={nameOf(r.accountId)}
              now={now}
              busy={opening === r.sessionId}
              onOpen={() => void openRow(r)}
            />
          ))}
        </div>
      ) : null}
    </section>
  )
}
