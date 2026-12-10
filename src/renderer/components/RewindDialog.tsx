// Rewind to here (#170): pick code only, code and chat, or chat only; the files the rewind
// would change are read from the checkpoint first, with warnings for changes made outside
// the agent since and for a branch that moved. Folders that aren't git repos say so.
import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import type { RewindPreview } from '@shared/chat'
import { useActions, useServices } from '../app/services'
import {
  REWIND_MODES,
  blockedReason,
  filesSummary,
  touchesFiles,
  type RewindMode
} from '../lib/rewind'
import { Dialog } from './Dialog'
import { clockOpts } from '../lib/time'

const CHANGE_LABEL = { add: 'restored', modify: 'reverted', delete: 'deleted' } as const

export function RewindDialog({ paneId, itemId }: { paneId: string; itemId: string }) {
  const actions = useActions()
  const { api, chat } = useServices()
  const thread = useSyncExternalStore(
    useCallback((cb) => chat.subscribe(paneId, cb), [chat, paneId]),
    () => chat.thread(paneId)
  )
  const item = thread.items.find((it) => it.id === itemId)
  const [preview, setPreview] = useState<RewindPreview | null>(null)
  const [mode, setMode] = useState<RewindMode>('code')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let live = true
    void api.chat.rewindPreview(paneId, itemId).then((p) => {
      if (!live) return
      setPreview(p)
      // No files to rewind with here: start on the choice that still works.
      if (!p.ok) setMode('chat')
    })
    return () => {
      live = false
    }
  }, [api, paneId, itemId])

  if (item?.kind !== 'user') return null
  const files = preview?.ok ? preview.files : []
  const blocked = blockedReason(mode, preview, thread.busy)
  const fileModes = touchesFiles(mode)
  const outside = new Set(preview?.ok ? preview.outside : [])

  const go = async (): Promise<void> => {
    setBusy(true)
    setError(null)
    const err = await actions.chatRewind(paneId, itemId, mode)
    setBusy(false)
    if (err) setError(err)
    else actions.closeModal()
  }

  return (
    <Dialog onClose={actions.closeModal} className="w4 rewind-dlg" labelledBy="rewind-t">
      <div className="dlg-hd">
        <h2 id="rewind-t">Rewind to here</h2>
      </div>
      <div className="dlg-bd">
        <blockquote className="rw-msg">{item.text.trim() || '(no text)'}</blockquote>
        <div className="rw-modes" role="radiogroup" aria-label="What to rewind">
          {REWIND_MODES.map((m) => {
            const off = touchesFiles(m.mode) && preview !== null && !preview.ok
            return (
              <label
                key={m.mode}
                className={`rw-mode${mode === m.mode ? ' on' : ''}${off ? ' off' : ''}`}
              >
                <input
                  type="radio"
                  name="rewind-mode"
                  value={m.mode}
                  checked={mode === m.mode}
                  disabled={off}
                  onChange={() => setMode(m.mode)}
                />
                <span className="rw-mode-t">{m.label}</span>
                <span className="rw-mode-h">{m.hint}</span>
              </label>
            )
          })}
        </div>

        {fileModes || (preview && !preview.ok) ? (
          <div className="rw-files" aria-live="polite">
            {!preview ? (
              <p className="rw-note">Reading the checkpoint…</p>
            ) : !preview.ok ? (
              <p className={`rw-note${preview.reason === 'error' ? ' err' : ''}`} role="status">
                {preview.error}
              </p>
            ) : (
              <>
                <div className="rw-files-hd">
                  <span>{filesSummary(files)}</span>
                  <span className="mono">
                    checkpoint{' '}
                    {new Date(preview.at * 1000).toLocaleTimeString(undefined, clockOpts())}
                  </span>
                </div>
                {files.length ? (
                  <ul aria-label="Files that will change">
                    {files.map((f) => (
                      <li key={f.path} className={outside.has(f.path) ? 'out' : ''}>
                        <span className={`rw-ch ${f.change}`}>{CHANGE_LABEL[f.change]}</span>
                        <span className="mono">{f.path}</span>
                      </li>
                    ))}
                  </ul>
                ) : null}
              </>
            )}
          </div>
        ) : null}

        {fileModes && preview?.ok && preview.outside.length ? (
          <p className="rw-warn" role="alert">
            {preview.outside.length === 1
              ? 'One file was changed outside the agent since this message: rewinding loses that change.'
              : `${preview.outside.length} files were changed outside the agent since this message: rewinding loses those changes.`}
          </p>
        ) : null}
        {fileModes && preview?.ok && preview.headMoved ? (
          <p className="rw-warn" role="note">
            The branch has moved since (a commit or a branch switch). Files go back; commits and the
            branch stay as they are.
          </p>
        ) : null}
        {mode !== 'code' ? (
          <p className="rw-note">
            Later messages leave the chat; this one goes back into the box to edit and send, in a
            new session that gets the conversation so far.
          </p>
        ) : null}
        {error ? (
          <p className="rw-note err" role="alert">
            {error}
          </p>
        ) : null}
      </div>
      <div className="dlg-ft">
        {thread.busy ? <span className="rw-block">{blocked}</span> : null}
        <button className="btn gh" onClick={actions.closeModal} data-autofocus>
          Cancel
        </button>
        <button
          className={`btn ${fileModes && files.length ? 'dng' : 'pri'}`}
          disabled={busy || blocked !== null}
          title={blocked ?? undefined}
          onClick={() => void go()}
        >
          {busy ? 'Rewinding…' : 'Rewind'}
        </button>
      </div>
    </Dialog>
  )
}
